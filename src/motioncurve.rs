//! Motion keyframe curve editing (RS-782).
//!
//! A MotionScene transition is measured in frames 0 to 100. A `<KeyFrame>`
//! pinned with `motion:framePosition` bends the rotation curve between the
//! endpoints; this module parses those keyframes, samples the midpoint frame,
//! and tells the editor whether the curve still matches a plain linear ramp.
//!
//! Everything is std only and free of crate references, so this file can be
//! compiled and tested on its own as a crate root.

/// Frame sampled by [`midpoint`]: the middle of a 0..=100 transition.
const MID_FRAME: u64 = 50;

/// Last frame of a transition, where the end value sits.
const END_FRAME: u64 = 100;

/// Parse `<KeyFrame motion:framePosition="50" android:rotation="45"/>` lines.
///
/// Attribute names are matched without their namespace prefix, and a line
/// that misses either attribute or carries an unparseable number is skipped:
/// one broken keyframe should not hide the rest of the curve. The result is
/// sorted by frame position because MotionScene files are not required to be
/// in order.
pub fn parse_keyframes(text: &str) -> Vec<(u64, f32)> {
    let mut keyframes: Vec<(u64, f32)> = text
        .lines()
        .filter(|line| is_keyframe_tag(line))
        .filter_map(parse_keyframe_line)
        .collect();
    keyframes.sort_by_key(|&(frame, _)| frame);
    keyframes
}

/// One keyframe line, or `None` when it is malformed.
fn parse_keyframe_line(line: &str) -> Option<(u64, f32)> {
    let frame = attr_value(line, "framePosition")?.parse::<u64>().ok()?;
    let rotation = attr_value(line, "rotation")?.parse::<f32>().ok()?;
    // NaN/inf would poison every later interpolation.
    if !rotation.is_finite() {
        return None;
    }
    Some((frame, rotation))
}

/// Linear ramp between two values, rounded to one decimal.
///
/// `fraction` is clamped to 0..=1 so a scrubber past an endpoint keeps the end
/// value instead of extrapolating; NaN is treated as the start.
pub fn linear(start: f32, end: f32, fraction: f32) -> f32 {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    one_decimal(start + (end - start) * fraction)
}

/// Value at any frame 0..=100, interpolated from the surrounding keyframes.
///
/// A keyframe exactly on `frame` wins outright. Otherwise the nearest
/// keyframe on each side is used, falling back to the transition endpoints
/// (frame 0 is `start`, frame 100 is `end`) when a side has none. Frames past
/// the end clamp to frame 100.
pub fn at_frame(start: f32, end: f32, keyframes: &[(u64, f32)], frame: u64) -> f32 {
    let frame = frame.min(END_FRAME);
    let mut before = (0, start);
    let mut after = (END_FRAME, end);
    for &(key_frame, value) in keyframes {
        if key_frame == frame {
            return value;
        }
        // `>=`/`<=` keep the nearest frame even when the slice is unsorted or
        // repeats a position.
        if key_frame < frame && key_frame >= before.0 {
            before = (key_frame, value);
        }
        if key_frame > frame && key_frame <= after.0 {
            after = (key_frame, value);
        }
    }
    // before.0 <= frame <= after.0 by construction, and a keyframe on the
    // frame returned above, so the span cannot be zero.
    let span = (after.0 - before.0) as f32;
    linear(before.1, after.1, (frame - before.0) as f32 / span)
}

/// Value at frame 50, interpolated from the surrounding keyframes.
///
/// Shorthand for [`at_frame`] at the midpoint, where a bent curve is easiest
/// to compare with the straight start->end ramp.
pub fn midpoint(start: f32, end: f32, keyframes: &[(u64, f32)]) -> f32 {
    at_frame(start, end, keyframes, MID_FRAME)
}

/// Whether the curve at frame 50 deviates from the straight start->end ramp
/// by more than 0.1, i.e. whether a keyframe actually bent it.
pub fn differs_from_linear(start: f32, end: f32, keyframes: &[(u64, f32)]) -> bool {
    (midpoint(start, end, keyframes) - linear(start, end, 0.5)).abs() > 0.1
}

/// One-line description such as `1 keyframe(s): 50 -> 45.0`.
///
/// Entries are comma separated so a whole curve fits in a header or a test
/// assertion.
pub fn summary(keyframes: &[(u64, f32)]) -> String {
    let entries: Vec<String> = keyframes
        .iter()
        .map(|&(frame, value)| format!("{frame} -> {:.1}", one_decimal(value)))
        .collect();
    let mut text = format!("{} keyframe(s):", keyframes.len());
    if !entries.is_empty() {
        text.push(' ');
        text.push_str(&entries.join(", "));
    }
    text
}

/// Round to the one decimal the UI shows, and never return `-0.0`.
fn one_decimal(value: f32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    let rounded = (value * 10.0).round() / 10.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

/// True when the line opens a `<KeyFrame ...>` tag, not a `<KeyFrameSet>`.
fn is_keyframe_tag(line: &str) -> bool {
    let Some((_, rest)) = line.split_once("<KeyFrame") else {
        return false;
    };
    matches!(rest.chars().next(), Some(c) if c.is_whitespace() || c == '>' || c == '/')
}

/// Value of `name="..."` in a tag, ignoring any namespace prefix.
///
/// Requiring `=` right after the name keeps `rotation` from matching
/// `rotationX`; the `motion:` or `android:` prefix is simply skipped by the
/// substring search.
fn attr_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag;
    while let Some(position) = rest.find(name) {
        let after = rest[position + name.len()..].trim_start();
        if let Some(after) = after.strip_prefix('=') {
            let after = after.trim_start();
            if let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') {
                let body = &after[quote.len_utf8()..];
                if let Some(end) = body.find(quote) {
                    return Some(&body[..end]);
                }
            }
        }
        rest = &rest[position + name.len()..];
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SNIPPET: &str = r#"<KeyFrameSet>
        <KeyFrame motion:framePosition="75" android:rotation="30"/>
        <KeyFrame motion:framePosition="25" android:rotation="10"/>
    </KeyFrameSet>"#;

    fn close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-4,
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn parses_two_keyframes_sorted() {
        assert_eq!(parse_keyframes(SNIPPET), vec![(25, 10.0), (75, 30.0)]);
    }

    #[test]
    fn parses_empty() {
        assert!(parse_keyframes("").is_empty());
        assert!(parse_keyframes("<KeyFrameSet/>").is_empty());
    }

    #[test]
    fn linear_interpolates_and_clamps() {
        close(linear(0.0, 100.0, 0.25), 25.0);
        close(linear(10.0, 20.0, 0.5), 15.0);
        close(linear(0.0, 10.0, 2.0), 10.0);
        // One decimal: 3.33 rounds to 3.3.
        close(linear(0.0, 10.0, 0.333), 3.3);
    }

    #[test]
    fn midpoint_uses_keyframe_at_50() {
        close(midpoint(0.0, 100.0, &[(50, 45.0)]), 45.0);
    }

    #[test]
    fn midpoint_interpolates_between_keyframes() {
        // Frame 50 is exactly halfway between 25 and 75.
        close(midpoint(0.0, 100.0, &[(25, 10.0), (75, 30.0)]), 20.0);
        // Uneven spacing: (50 - 25) / (100 - 25) = 1/3 of the way.
        close(midpoint(0.0, 100.0, &[(25, 0.0), (100, 30.0)]), 10.0);
    }

    #[test]
    fn at_frame_samples_any_position() {
        close(at_frame(0.0, 100.0, &[(25, 10.0), (75, 30.0)], 50), 20.0);
        close(at_frame(0.0, 100.0, &[(25, 10.0)], 25), 10.0);
        // Between the start and the first key.
        close(at_frame(0.0, 100.0, &[(25, 10.0)], 5), 2.0);
        // Past the end clamps to the end value.
        close(at_frame(0.0, 100.0, &[], 150), 100.0);
    }

    #[test]
    fn midpoint_without_keyframes_equals_linear() {
        assert_eq!(midpoint(10.0, 90.0, &[]), linear(10.0, 90.0, 0.5));
        close(midpoint(10.0, 90.0, &[]), 50.0);
    }

    #[test]
    fn differs_from_linear_is_true_for_bent_curve() {
        assert!(differs_from_linear(0.0, 100.0, &[(50, 45.0)]));
    }

    #[test]
    fn differs_from_linear_is_false_for_straight_curve() {
        assert!(!differs_from_linear(0.0, 100.0, &[]));
        // Keyframes on the straight line do not change the midpoint.
        assert!(!differs_from_linear(
            0.0,
            100.0,
            &[(25, 25.0), (75, 75.0)]
        ));
    }

    #[test]
    fn summary_lists_keyframes() {
        assert_eq!(summary(&[(50, 45.0)]), "1 keyframe(s): 50 -> 45.0");
        assert_eq!(summary(&[]), "0 keyframe(s):");
        assert_eq!(
            summary(&[(10, 5.0), (50, 45.5)]),
            "2 keyframe(s): 10 -> 5.0, 50 -> 45.5"
        );
    }

    #[test]
    fn malformed_line_is_skipped() {
        let text = r#"
            <KeyFrame motion:framePosition="50" android:rotation="45"/>
            <KeyFrame motion:framePosition="oops" android:rotation="10"/>
            <KeyFrame motion:framePosition="25" android:rotation="not-a-number"/>
            <KeyFrame motion:framePosition="75"/>
            garbage
            <KeyFrame motion:framePosition="10" android:rotation="5"/>
        "#;
        assert_eq!(parse_keyframes(text), vec![(10, 5.0), (50, 45.0)]);
    }
}
