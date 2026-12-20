//! Two-finger pinch gesture synthesis for the emulator.
//!
//! A pinch is two touch points moving over a number of frames, so the whole
//! gesture is linear interpolation between a start and an end pair. These
//! helpers build the frames, describe them as `adb shell input` commands, and
//! measure what the gesture does: the zoom factor implied by the finger
//! distance and whether the gesture center stayed put (a pinch that zooms
//! around a fixed point) or drifted (a pinch mixed with a pan).
//!
//! Everything is pure computation over plain data; callers decide how to send
//! the commands or draw the frames.

/// One finger position in device-screen pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TouchPoint {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

/// Build `steps + 1` frames from `start` to `end`, inclusive.
///
/// Each frame interpolates every coordinate, and the ids are carried from the
/// start pair so every frame is a snapshot of the same two fingers. A
/// zero-step gesture still yields one frame: the start pose.
pub fn pinch(start: &[TouchPoint; 2], end: &[TouchPoint; 2], steps: u32) -> Vec<Vec<TouchPoint>> {
    let mut frames = Vec::with_capacity(steps as usize + 1);
    for index in 0..=steps {
        // Guard the single-frame case: 0 / 0 would be NaN.
        let t = if steps == 0 {
            0.0
        } else {
            index as f32 / steps as f32
        };
        let frame = start
            .iter()
            .zip(end.iter())
            .map(|(from, to)| TouchPoint {
                id: from.id,
                x: lerp(from.x, to.x, t),
                y: lerp(from.y, to.y, t),
            })
            .collect();
        frames.push(frame);
    }
    frames
}

/// Mean position of `points`, rounded to one decimal.
///
/// Empty input has no mean, so it reports the origin instead of NaN.
pub fn center(points: &[TouchPoint]) -> (f32, f32) {
    if points.is_empty() {
        return (0.0, 0.0);
    }
    let count = points.len() as f32;
    let x = points.iter().map(|point| point.x).sum::<f32>() / count;
    let y = points.iter().map(|point| point.y).sum::<f32>() / count;
    (round1(x), round1(y))
}

/// Distance between exactly two points, rounded to two decimals.
///
/// Anything else (zero, one or more than two points) has no single
/// point-to-point distance and reports `0.0`.
pub fn distance(points: &[TouchPoint]) -> f32 {
    if points.len() != 2 {
        return 0.0;
    }
    let dx = points[1].x - points[0].x;
    let dy = points[1].y - points[0].y;
    round2((dx * dx + dy * dy).sqrt())
}

/// End distance divided by start distance.
///
/// Fingers that start on the same spot have no baseline to zoom from, so the
/// result is `0.0` rather than infinity.
pub fn zoom_factor(start: &[TouchPoint; 2], end: &[TouchPoint; 2]) -> f32 {
    let start_distance = distance(start);
    if start_distance == 0.0 {
        return 0.0;
    }
    distance(end) / start_distance
}

/// One `input motionevent` command per frame.
///
/// The first frame presses the first finger (`DOWN`), the second finger joins
/// (`POINTER_DOWN`), middle frames move, and the fingers leave in reverse
/// order (`POINTER_UP`, `UP`). Each command carries every point's id and
/// coordinates so a log line is enough to replay the frame.
pub fn command_frames(frames: &[Vec<TouchPoint>]) -> Vec<String> {
    frames
        .iter()
        .enumerate()
        .map(|(index, frame)| {
            let event = event_name(index, frames.len());
            let points = frame
                .iter()
                .map(|point| format!("{} {:.1} {:.1}", point.id, point.x, point.y))
                .collect::<Vec<_>>()
                .join(" ");
            if points.is_empty() {
                format!("input motionevent {event}")
            } else {
                format!("input motionevent {event} {points}")
            }
        })
        .collect()
}

/// `N frame(s), zoom X.XX` for the whole gesture.
///
/// The zoom is measured from the first to the last frame; frames that do not
/// hold exactly two points have no meaningful distance and report `0.00`.
pub fn summary(frames: &[Vec<TouchPoint>]) -> String {
    let zoom = match (frames.first(), frames.last()) {
        (Some(first), Some(last)) if first.len() == 2 && last.len() == 2 => {
            zoom_factor(&[first[0], first[1]], &[last[0], last[1]])
        }
        _ => 0.0,
    };
    format!("{} frame(s), zoom {:.2}", frames.len(), zoom)
}

/// True when every frame's center is within 0.5 px of the first frame's.
///
/// This is the "does the map stay under the fingers" check: a symmetric pinch
/// passes, a pinch that also pans fails. No frames at all is vacuously stable.
pub fn center_stable(frames: &[Vec<TouchPoint>]) -> bool {
    let Some(first) = frames.first() else {
        return true;
    };
    let anchor = center(first);
    frames.iter().all(|frame| {
        let (x, y) = center(frame);
        let dx = x - anchor.0;
        let dy = y - anchor.1;
        (dx * dx + dy * dy).sqrt() <= 0.5
    })
}

/// A synthesized pinch ready for the emulator.
#[derive(Debug, Clone, PartialEq)]
pub struct Gesture {
    pub frames: Vec<Vec<TouchPoint>>,
    /// `input motionevent` line per frame.
    pub commands: Vec<String>,
    /// End distance divided by start distance.
    pub zoom: f32,
    /// True when the gesture center stayed under the fingers.
    pub center_stable: bool,
    /// `zoom in`, `zoom out` or `unchanged`.
    pub direction: &'static str,
    pub summary: String,
}

/// Build and describe a pinch.
///
/// The direction follows the finger distance: farther apart zooms in, closer
/// zooms out, equal is unchanged.
pub fn gesture(start: &[TouchPoint; 2], end: &[TouchPoint; 2], steps: u32) -> Gesture {
    let frames = pinch(start, end, steps);
    let zoom = zoom_factor(start, end);
    Gesture {
        zoom,
        center_stable: center_stable(&frames),
        direction: if zoom > 1.0 {
            "zoom in"
        } else if zoom < 1.0 {
            "zoom out"
        } else {
            "unchanged"
        },
        summary: summary(&frames),
        commands: command_frames(&frames),
        frames,
    }
}

/// Event for frame `index` of `len`: press, join, move, leave, release.
fn event_name(index: usize, len: usize) -> &'static str {
    if index == 0 {
        return "DOWN";
    }
    if index == len - 1 {
        return "UP";
    }
    // Short gestures have no middle to split into pointer events.
    if len > 3 {
        if index == 1 {
            return "POINTER_DOWN";
        }
        if index == len - 2 {
            return "POINTER_UP";
        }
    }
    "MOVE"
}

/// Linear interpolation; `t` is expected in `0..=1`.
fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

/// Round to one decimal (pixel tenths).
fn round1(value: f32) -> f32 {
    (value * 10.0).round() / 10.0
}

/// Round to two decimals, so reported measurements are stable and readable.
fn round2(value: f32) -> f32 {
    (value * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(id: u32, x: f32, y: f32) -> TouchPoint {
        TouchPoint { id, x, y }
    }

    fn approx(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() < 1e-4
    }

    #[test]
    fn pinch_returns_steps_plus_one_frames() {
        let start = [point(0, 100.0, 100.0), point(1, 200.0, 100.0)];
        let end = [point(0, 100.0, 100.0), point(1, 300.0, 100.0)];

        assert_eq!(pinch(&start, &end, 4).len(), 5);
        assert_eq!(pinch(&start, &end, 0).len(), 1);
    }

    #[test]
    fn pinch_interpolates_each_frame() {
        let start = [point(0, 100.0, 100.0), point(1, 200.0, 100.0)];
        let end = [point(0, 100.0, 100.0), point(1, 300.0, 100.0)];
        let frames = pinch(&start, &end, 2);

        // t = 0, 0.5, 1: the second finger walks 200 -> 250 -> 300.
        assert_eq!(frames[0], start.to_vec());
        assert_eq!(frames[1][1], point(1, 250.0, 100.0));
        assert_eq!(frames[2], end.to_vec());
    }

    #[test]
    fn pinch_keeps_ids() {
        let start = [point(7, 0.0, 0.0), point(9, 10.0, 0.0)];
        let end = [point(7, 0.0, 0.0), point(9, 20.0, 0.0)];

        for frame in pinch(&start, &end, 3) {
            assert_eq!(frame[0].id, 7);
            assert_eq!(frame[1].id, 9);
        }
    }

    #[test]
    fn center_is_mean_position_at_one_decimal() {
        let points = [point(0, 10.0, 20.0), point(1, 30.0, 40.0)];
        assert_eq!(center(&points), (20.0, 30.0));

        let points = [point(0, 0.0, 0.0), point(1, 1.0, 0.0)];
        assert_eq!(center(&points), (0.5, 0.0));

        // 0.05 rounds up to one decimal.
        let points = [point(0, 0.0, 0.0), point(1, 0.1, 0.0)];
        assert_eq!(center(&points), (0.1, 0.0));
    }

    #[test]
    fn distance_between_two_points_at_two_decimals() {
        let points = [point(0, 0.0, 0.0), point(1, 3.0, 4.0)];
        assert_eq!(distance(&points), 5.0);

        let points = [point(0, 0.0, 0.0), point(1, 1.0, 1.0)];
        assert!(approx(distance(&points), 1.41));

        // Not exactly two points: nothing to measure.
        assert_eq!(distance(&[]), 0.0);
        assert_eq!(distance(&[point(0, 0.0, 0.0)]), 0.0);
        assert_eq!(
            distance(&[point(0, 0.0, 0.0), point(1, 1.0, 1.0), point(2, 2.0, 2.0)]),
            0.0
        );
    }

    #[test]
    fn zoom_factor_is_end_over_start_distance() {
        let start = [point(0, 0.0, 0.0), point(1, 100.0, 0.0)];

        let end = [point(0, 0.0, 0.0), point(1, 200.0, 0.0)];
        assert!(approx(zoom_factor(&start, &end), 2.0));

        let end = [point(0, 0.0, 0.0), point(1, 50.0, 0.0)];
        assert!(approx(zoom_factor(&start, &end), 0.5));
    }

    #[test]
    fn zoom_factor_is_zero_when_start_distance_is_zero() {
        let start = [point(0, 10.0, 10.0), point(1, 10.0, 10.0)];
        let end = [point(0, 10.0, 10.0), point(1, 20.0, 20.0)];
        assert_eq!(zoom_factor(&start, &end), 0.0);
    }

    #[test]
    fn command_frames_cover_down_move_and_up() {
        let start = [point(0, 100.0, 100.0), point(1, 200.0, 100.0)];
        let end = [point(0, 100.0, 100.0), point(1, 300.0, 100.0)];
        let commands = command_frames(&pinch(&start, &end, 4));

        assert_eq!(commands.len(), 5);
        assert!(commands[0].starts_with("input motionevent DOWN"));
        assert!(commands[0].contains("0 100.0 100.0"));
        assert!(commands[0].contains("1 200.0 100.0"));
        assert!(commands[1].starts_with("input motionevent POINTER_DOWN"));
        assert!(commands[2].starts_with("input motionevent MOVE"));
        assert!(commands[3].starts_with("input motionevent POINTER_UP"));
        assert!(commands[4].starts_with("input motionevent UP"));
    }

    #[test]
    fn center_is_stable_for_symmetric_pinch() {
        let start = [point(0, 100.0, 100.0), point(1, 200.0, 100.0)];
        let end = [point(0, 50.0, 100.0), point(1, 250.0, 100.0)];
        assert!(center_stable(&pinch(&start, &end, 4)));
    }

    #[test]
    fn center_is_not_stable_when_gesture_pans() {
        let start = [point(0, 100.0, 100.0), point(1, 200.0, 100.0)];
        let end = [point(0, 120.0, 100.0), point(1, 220.0, 100.0)];
        assert!(!center_stable(&pinch(&start, &end, 4)));
    }

    #[test]
    fn summary_counts_frames_and_reports_zoom() {
        let start = [point(0, 0.0, 0.0), point(1, 100.0, 0.0)];
        let end = [point(0, 0.0, 0.0), point(1, 200.0, 0.0)];
        assert_eq!(summary(&pinch(&start, &end, 4)), "5 frame(s), zoom 2.00");
    }

    #[test]
    fn empty_input_is_handled() {
        assert_eq!(center(&[]), (0.0, 0.0));
        assert_eq!(distance(&[]), 0.0);
        assert!(command_frames(&[]).is_empty());
        assert_eq!(summary(&[]), "0 frame(s), zoom 0.00");
        assert!(center_stable(&[]));
    }

    #[test]
    fn gesture_describes_a_symmetric_spread() {
        let start = [point(0, 200.0, 300.0), point(1, 400.0, 300.0)];
        let end = [point(0, 150.0, 300.0), point(1, 450.0, 300.0)];
        let gesture = gesture(&start, &end, 4);
        assert_eq!(gesture.zoom, 1.5);
        assert_eq!(gesture.direction, "zoom in");
        assert!(gesture.center_stable);
        assert_eq!(gesture.summary, "5 frame(s), zoom 1.50");
        assert_eq!(gesture.commands.len(), gesture.frames.len());
        assert!(gesture.commands[0].contains("DOWN"));
        assert!(gesture.commands.last().unwrap().contains("UP"));
    }

    #[test]
    fn gesture_detects_zoom_out_and_drift() {
        let start = [point(0, 200.0, 300.0), point(1, 400.0, 300.0)];
        let inward = [point(0, 250.0, 300.0), point(1, 350.0, 300.0)];
        assert_eq!(gesture(&start, &inward, 2).direction, "zoom out");

        // Both fingers move right: the center drifts with them.
        let shifted = [point(0, 300.0, 300.0), point(1, 500.0, 300.0)];
        let drifted = gesture(&start, &shifted, 2);
        assert!(!drifted.center_stable);
        assert_eq!(drifted.zoom, 1.0);
        assert_eq!(drifted.direction, "unchanged");
    }
}
